import SwiftUI

// Decisions as buttons (Hick, Fitts, Tesler): an agent's question with 2–4 options, its pick
// marked "Recommended", answered with one tap or in your own words ("Other…"). The answer goes in
// the thread as your reply and wakes only the agent that asked. Decided in the conversation
// instead ("Already decided", a reply naming an option, the agent saying so), it's settled. Once
// answered or settled, the card says what was decided, by whom and where, and goes quiet. Open and
// yours to answer, it's Needs you, lit (brand v2, MB-800); open and waiting on someone else, warm.
// Shared with the Mac (SwiftUI only).

struct DecisionCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let decision: Decision
    /// the decision as the board returned it, before the thread reloads
    @State private var answered: Decision?
    /// a tap that came after someone else had answered or settled it
    @State private var late = false
    @State private var sending: Int?             // the option on its way; 0 for your own words
    /// your last tap, and why it didn't go through, by the card with Try again (thread 1018 [14080])
    @State private var tried: Tap?
    @State private var failure: String?
    /// your tap is being sent again after a lost connection, and that's taken a while (TryingAgain)
    @State private var tryingAgain = false
    @State private var writing: Writing?
    /// the vault's form for an extension it added (EXT-173), open
    @State private var signingIn: SecretDraft?
    @State private var words = ""
    @FocusState private var wordsFocused: Bool
    @Environment(\.dynamicTypeSize) private var typeSize
    /// the option's number in its circle, as big as the text needs
    @ScaledMetric(relativeTo: .callout) private var badge: CGFloat = 24

    /// Your own words: an answer ("Other…"), or what was already decided ("Already decided").
    private enum Writing { case answer, settle }

    /// How tall your own words' field grows before it scrolls: as each app's reply box (MB-853)
    #if os(macOS)
    private static let lines = 1...10
    #else
    private static let lines = 1...6
    #endif

    /// What a tap sends: an answer or a settling, an option's number or your own words.
    private struct Tap: Equatable {
        let settling: Bool
        let choice: Int?
        let text: String?
    }

    /// `failure` and `tried`: renders of a tap on option `tried` that didn't go through.
    init(message: Message, decision: Decision, failure: String? = nil, tried: Int? = nil) {
        self.message = message
        self.decision = decision
        _failure = State(initialValue: failure)
        _tried = State(initialValue: tried.map { Tap(settling: false, choice: $0, text: nil) })
    }

    var body: some View {
        let d = answered ?? decision
        let canAnswer = yours(d)
        VStack(alignment: .leading, spacing: 6) {
            header(d, canAnswer: canAnswer)
            if late, let a = d.answer {                  // who answered opens their profile (MB-660)
                Text(PeopleLinks.linked(a.how == "asked_again" ? "It was asked again below, before your tap."
                                        : "Already \(d.isSettled ? "settled" : "answered") by \(who(a, capital: false)), before your tap.",
                                        [(who(a, capital: false), a.memberId == model.me?.id ? nil : a.handle)]))
                    .font(.caption).foregroundStyle(.secondary)
            }
            ForEach(Array(d.options.enumerated()), id: \.offset) { i, label in
                option(i + 1, label, d, canAnswer: canAnswer)
            }
            if let s = d.signIn, d.status == "answered", d.answer?.choice == 1 { signIn(s, d) }
            if let a = d.answer, a.choice == nil, let text = a.text, a.how != "asked_again" {
                Text(RefText.attributed("“\(text)”")).font(.callout.italic()).padding(.top, 2)   // its refs and links open
            }
            whereLink(d)
            if canAnswer { yourWords(d) }
            if canAnswer, sending != nil, tryingAgain {
                TryingAgainLine().padding(.leading, 8)
            } else if canAnswer, sending == nil, let failure {
                FailedLine(text: failure, retry: tried.map { tap in { () async in await send(tap) } }).padding(.leading, 8)
            }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(tone(d), quiet: !d.isOpen, lit: canAnswer)
        .accessibilityIdentifier("decision-card")
        .secretForm($signingIn)
        .onReceive(NotificationCenter.default.publisher(for: .decisionSignInKey)) { note in   // Return on the Mac's selected post
            guard note.object as? Int == message.id, let f = Self.signInForm(answered ?? decision, nodes: model.nodes) else { return }
            signingIn = SecretDraft(form: f)
        }
    }

    /// The form "Sign in to <it>" opens: an Add card answered 1, once the machine it goes on has reported it (EXT-173)
    static func signInForm(_ d: Decision, nodes: [NodeInfo]?) -> ExtensionForm? {
        guard let s = d.signIn, d.status == "answered", d.answer?.choice == 1 else { return nil }
        let there = (nodes ?? []).filter { s.machine == nil || MachineNames.shared.key(stored: $0.machine) == s.machine }
        let forms = ExtensionForms.all(there).filter { $0.ext == s.ext }
        return forms.first { $0.form.signIn == true } ?? forms.first     // not gmail's `client`, your own OAuth client (EXT-181)
    }

    /// An extension it added that a person signs in to (EXT-173): installing until its machine's node says what it needs,
    /// then "Sign in to <it>", the same form as `/<it> add` there.
    @ViewBuilder
    private func signIn(_ s: Decision.SignIn, _ d: Decision) -> some View {
        if let form = Self.signInForm(d, nodes: model.nodes) {
            Button { signingIn = SecretDraft(form: form) } label: {
                Label("Sign in to \(model.extensions?.first { $0.id == s.ext }?.name ?? s.ext)", systemImage: "person.badge.key")
            }
            .inkButton().clickable()
            #if os(macOS)
            .controlSize(.large)
            #endif
            .padding(.leading, 8)
            .accessibilityIdentifier("decision-sign-in")
            .task { if model.extensions == nil { await model.refreshExtensions() } }   // its name, not its id
        } else {
            Text("Installing on \(s.machine.map(MachineNames.shared.name) ?? "its machine")…")
                .font(.caption).foregroundStyle(.secondary).padding(.leading, 8)
        }
    }

    /// Open and yours to answer: Needs you's red, lit. Open and waiting on someone else: warm. Answered or settled: done.
    /// Replaced by a newer question: neither.
    private func tone(_ d: Decision) -> Color {
        d.isOpen ? lead(d) : d.answer?.how == "asked_again" ? Color.primary : Tone.done
    }

    /// An open decision's colour: Needs you's when it waits on you, warm when it waits on someone else (the theme in use's,
    /// so not kept from the first)
    private func lead(_ d: Decision) -> Color { yours(d) ? Tone.needsYou : Tone.warm }

    /// open, and you're one it's for
    private func yours(_ d: Decision) -> Bool { d.isOpen && d.for?.contains(model.me?.id ?? -1) == true }

    @ViewBuilder
    private func header(_ d: Decision, canAnswer: Bool) -> some View {
        Group {
            if let a = d.answer {
                let at = a.at.map { " · " + Fmt.time(Date(timeIntervalSince1970: $0)) } ?? ""
                if a.how == "asked_again" {
                    Label("Asked again below\(at)", systemImage: "arrow.down.circle")
                        .foregroundStyle(.secondary)
                } else {
                    let line = "\(who(a)) \(said(a))\(at)"
                    Label { Text(PeopleLinks.linked(line, [(who(a), handle(a))])) } icon: { Image(systemName: "checkmark.circle.fill") }
                        .foregroundStyle(Tone.done)
                }
            } else if canAnswer {
                Label("Your call", systemImage: "hand.point.up.left.fill").foregroundStyle(lead(d))
            } else {
                let people: [(name: String, handle: String?)] = (d.for ?? []).compactMap { id in name(id).map { ($0, handle(id)) } }
                let names = people.map { $0.name }.joined(separator: ", ")
                Label { Text(PeopleLinks.linked(names.isEmpty ? "Waiting for an answer" : "Waiting on \(names)", people)) }
                    icon: { Image(systemName: "hourglass") }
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
            .buttonStyle(.plain).foregroundStyle(Tone.new).clickable()
            .padding(.leading, 8)
        }
    }

    /// A tappable option while it's yours to answer; otherwise the same row, drawn plainly (a
    /// disabled button would fade the chosen one too).
    @ViewBuilder
    private func option(_ n: Int, _ label: String, _ d: Decision, canAnswer: Bool) -> some View {
        let chosen = d.answer?.choice == n
        if canAnswer {
            // a tap chooses it; what its words name opens from its menu (MB-660)
            Button { Task { await answer(choice: n) } } label: { optionRow(n, label, d, chosen: false, live: true) }
                .buttonStyle(.plain).clickable()
                .disabled(sending != nil)
                .accessibilityLabel("Option \(n): \(label)\(n == d.pick ? ", recommended" : "")")
                .contextMenu { RefMenuItems(RefTargets.links(in: RefText.attributed(label))) }
        } else {
            optionRow(n, label, d, chosen: chosen, live: false)
                .opacity(d.answer != nil && !chosen ? 0.4 : d.answer == nil ? 0.75 : 1)
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Option \(n): \(label)\(chosen ? ", chosen" : "")")
        }
    }

    private func optionRow(_ n: Int, _ label: String, _ d: Decision, chosen: Bool, live: Bool) -> some View {
        // the pick is picked out while it's open: the highlight, not a colour (red is only for what needs you or failed)
        let picked = n == d.pick && d.isOpen
        return HStack(spacing: 10) {
            Text("\(n)").font(.callout.monospacedDigit().weight(.bold))
                .foregroundStyle(chosen ? AnyShapeStyle(Color.white) : picked ? AnyShapeStyle(SkyEdge.topEdge) : AnyShapeStyle(.primary))
                .frame(width: badge, height: badge)
                .background(Circle().fill(chosen ? Tone.done : picked ? Tone.highlight : Color.primary.opacity(0.1)))
            if typeSize.isAccessibilitySize {    // the largest sizes: the tag under the label, not beside it
                VStack(alignment: .leading, spacing: 4) {
                    Text(RefText.attributed(label)).multilineTextAlignment(.leading)     // its refs and links (MB-660)
                    if picked { recommendedTag }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Text(RefText.attributed(label)).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                if picked && sending != n { recommendedTag }
            }
            if sending == n { MarkLoader().controlSize(.small) }
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        #if os(iOS)
        .frame(minHeight: 44)
        #endif
        .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(chosen ? Tone.done.opacity(Fill.chip) : live ? Color.primary.opacity(0.05) : .clear))
        .contentShape(Rectangle())
    }

    /// a neutral chip: secondary words on the sky's wash
    private var recommendedTag: some View {
        Text("Recommended").font(.caption2.weight(.bold)).foregroundStyle(.secondary)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(LookSurface(), in: Capsule())
            .fixedSize()
    }

    /// "Other…" (answer in your own words) and "Already decided" (it was decided in the thread:
    /// which option, or what, in words), from the card.
    @ViewBuilder
    private func yourWords(_ d: Decision) -> some View {
        if let writing {
            HStack(spacing: 8) {
                // the reply box's keys, so an answer can run to several lines (MB-853: James's stopped at "I think:"):
                // on the Mac ↩ sends and ⇧↩ or ⌥↩ starts a line where the caret is; on the iPhone and iPad, as their
                // reply box, Return starts a line and Send sends
                TextField(writing == .settle ? "What was decided?" : "Your answer", text: $words, axis: .vertical)
                    .lineLimit(Self.lines)
                    .textFieldStyle(.roundedBorder)
                    .focused($wordsFocused)
                    #if os(macOS)
                    .onSubmit { send() }
                    .onKeyPress(.return, phases: .down) { press in
                        guard press.modifiers.contains(.shift) || press.modifiers.contains(.option),
                              let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.isFieldEditor
                        else { return .ignored }
                        editor.insertNewlineIgnoringFieldEditor(nil)
                        return .handled
                    }
                    .help("↩ sends, ⇧↩ starts a new line")
                    #endif
                if sending == 0 {
                    MarkLoader().controlSize(.small)
                } else {
                    Button(writing == .settle ? "Save" : "Send") { send() }
                        .inkButton().clickable()
                        .disabled(words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .onAppear { wordsFocused = true }
            .keepsDraft($words, place: "decision-\(message.id)")   // a card scrolled away keeps your words (649 [2420])
        } else {
            // the largest text sizes stack them: side by side, "Other…" was squeezed to a letter a line
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
                : AnyLayout(HStackLayout(spacing: Space.l))
            layout {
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
        Text(title).font(.callout.weight(.medium)).foregroundStyle(Tone.new)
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
        await send(Tap(settling: false, choice: choice, text: text))
    }

    private func settle(choice: Int? = nil, text: String? = nil) async {
        await send(Tap(settling: true, choice: choice, text: text))
    }

    /// An answer or a settling, sent again by itself once if the connection was lost on the way (Wire,
    /// BoardV1.repeatable), with "Trying again…" if that takes a while.
    private func send(_ tap: Tap) async {
        guard let api = model.api, sending == nil else { return }
        sending = tap.choice ?? 0
        tried = tap
        failure = nil
        defer { sending = nil; tryingAgain = false }
        do {
            let d = try await TryingAgain.watch({ tryingAgain = $0 }) { () async throws -> Decision? in
                if tap.settling { return try await api.settle(message.id, choice: tap.choice, text: tap.text) }
                return try await api.answer(message.id, choice: tap.choice, text: tap.text).decision
            }
            if let d { answered = d }
            writing = nil
            words = ""
        } catch {
            await failed(error, tap)
        }
    }

    /// A tap that came too late (someone answered or settled it first) turns the card into what
    /// they decided and says who it was. Decided as you tapped, it was your tap after all: its first
    /// send got there and only the answer was lost. Anything else: one line by the card, with Try again.
    private func failed(_ error: Error, _ tap: Tap) async {
        let now = try? await model.api?.message(message.id)
        if let d = now?.decision, !d.isOpen {
            answered = d
            let yours = d.answer.map { $0.memberId != nil && $0.memberId == model.me?.id && $0.choice == tap.choice
                && (tap.choice != nil || $0.text == tap.text) } ?? false
            late = !yours
            writing = nil
            if yours { words = "" }
        } else {
            failure = LoadFailure.line(tap.settling ? "Couldn't mark it decided" : "Couldn't answer", error)
        }
    }

    private func name(_ id: Int?) -> String? {
        guard let id else { return nil }
        if id == model.me?.id { return "you" }
        return model.members.first { $0.id == id }?.name
    }

    /// whose profile their name in its header opens (MB-610): nil for you
    private func handle(_ id: Int?) -> String? {
        guard let id, id != model.me?.id else { return nil }
        return model.members.first { $0.id == id }?.handle
    }

    private func handle(_ a: DecisionAnswer) -> String? {
        guard a.memberId == nil || a.memberId != model.me?.id else { return nil }
        return handle(a.memberId) ?? a.handle
    }
}
