import SwiftUI

// A post's sign-ins as one card under its words (MB-1056, the Checklist design): a headline that says where things
// stand, a row a sign-in, and "For @cfo on mac-m4" folded. Core names each sign-in in the post's text (a go link, or a
// bare sgn_N) and carries its SignInSummary in Linked, so the card follows the post: a sign-in that changes changes
// the post, which the channel fetches again. Only the person it's for gets buttons; anyone else sees the state and
// whom it waits for. Shared with the Mac (SwiftUI only).

/// One sign-in a post names, as its card draws it.
struct SignInRow: Codable, Hashable, Identifiable {
    let id: String                  // sgn_N
    let service: String             // the extension's id, or the MCP server's name
    let name: String                // PayPal, Google Drive
    var person: String? = nil       // whose it is, a handle: only they get the buttons
    var agent: String? = nil        // the agent that asked for it, a handle; none from a form
    var machine: String? = nil      // its machine's key (MachineNames)
    let state: String               // waiting | finishing | done | failed | expired
    var expiresAt: Double? = nil
    var doneAt: Double? = nil
    var account: String? = nil      // done: the label it was stored as (example)
    var error: String? = nil        // failed: why, in a person's words
    /// the go link the post names it by, which opens it; nil for one named as sgn_N
    var link: String? = nil

    /// Its state now: a link that ran out while the post wasn't fetched again is expired already.
    func state(at now: Date) -> String {
        if state == "waiting", let expiresAt, expiresAt <= now.timeIntervalSince1970 { return "expired" }
        return state
    }
}

enum SignInCard {
    /// The sign-ins a post's text names, in the order it names them, once each; nil for none (or a core before MB-1056).
    static func rows(_ refs: [Components.Schemas.TextRef]?, linked: Linked) -> [SignInRow]? {
        let summaries = Dictionary((linked.refs?.signIns ?? []).compactMap { s in s.id.map { ($0, s) } }) { a, _ in a }
        var seen = Set<String>()
        let rows: [SignInRow] = (refs ?? []).compactMap { r in
            guard let id = r.object?.signIn?.id, let s = summaries[id], seen.insert(id).inserted,
                  let state = BoardV1.word(s.state, "STATE_") else { return nil }
            // the go link as written: bare, or inside a markdown link's brackets
            let written = r.written.flatMap { w in w.range(of: #"https://[^\s)\]>]+"#, options: .regularExpression).map { String(w[$0]) } }
            return SignInRow(id: id, service: s.service?.id ?? "", name: s.serviceName ?? s.service?.id ?? "Sign-in",
                             person: linked.member(s.person)?.handle, agent: linked.member(s.agent)?.handle,
                             machine: MachineNames.shared.key(s.machine), state: state,
                             expiresAt: BoardV1.seconds(s.expiresAt), doneAt: BoardV1.seconds(s.doneAt),
                             account: s.account, error: s.error,
                             link: written)
        }
        return rows.isEmpty ? nil : rows
    }

    /// The post's words without the links (or sgn_N) the card draws, as the design shows them, and its other references
    /// moved to match. A markdown link around one goes with it, and the space before it. Only the body's own (`block`).
    static func hidingNamed(_ text: String, refs: [Components.Schemas.TextRef]?, block: String?, rows: [SignInRow]?)
        -> (text: String, refs: [Components.Schemas.TextRef]?) {
        guard let rows, let refs else { return (text, refs) }
        let ids = Set(rows.map(\.id))
        let s = text as NSString
        func ours(_ r: Components.Schemas.TextRef) -> Bool { block == nil || r.block?.id == nil || r.block?.id == block }
        var cuts: [NSRange] = refs.flatMap { r -> [NSRange] in
            guard ours(r), let id = r.object?.signIn?.id, ids.contains(id), let a = r.start.map(Int.init), let b = r.end.map(Int.init),
                  a >= 0, b > a, b <= s.length else { return [] }
            // `[PayPal](<go link>)`: its words stay, the brackets and the link go
            if b < s.length, s.character(at: b) == 0x29, a >= 2, s.substring(with: NSRange(location: a - 2, length: 2)) == "](" {
                let open = s.range(of: "[", options: .backwards, range: NSRange(location: 0, length: a - 2))
                if open.location != NSNotFound, !s.substring(with: NSRange(location: open.location, length: a - 2 - open.location)).contains("\n") {
                    return [NSRange(location: open.location, length: 1), NSRange(location: a - 2, length: b + 1 - (a - 2))]
                }
            }
            var lo = a, hi = b
            while lo > 0, s.character(at: lo - 1) == 0x20 { lo -= 1 }      // the space before it, or at the start the one after
            if lo == 0 { while hi < s.length, s.character(at: hi) == 0x20 { hi += 1 } }
            return [NSRange(location: lo, length: hi - lo)]
        }
        guard !cuts.isEmpty else { return (text, refs) }
        // a line the cuts leave as only a label ("Mercury:", "- PayPal:") goes too, with its line break (the one before
        // it on the last line); the cuts are each inside one line. Lines in order, each with only its own named cuts: a last
        // line's cut starts on the line before's break
        let named = cuts
        for line in Set(named.map { s.lineRange(for: NSRange(location: $0.location, length: 0)) }).sorted(by: { $0.location < $1.location }) {
            let mine = named.filter { NSLocationInRange($0.location, line) }
            let left = NSMutableString(string: s.substring(with: line))
            for c in mine.sorted(by: { $0.location > $1.location }) {
                left.deleteCharacters(in: NSRange(location: c.location - line.location, length: c.length))
            }
            let words = (left as String).trimmingCharacters(in: .whitespacesAndNewlines)
            guard words.range(of: #"^(?:[-*•+]\s+|\d+[.)]\s+)?[^:\n]{1,40}:\**$"#, options: .regularExpression) != nil else { continue }
            cuts.removeAll { mine.contains($0) }
            let broken = s.substring(with: line).hasSuffix("\n")
            cuts.append(broken || line.location == 0 ? line : NSRange(location: line.location - 1, length: line.length + 1))
        }
        cuts.sort { $0.location < $1.location }
        cuts = cuts.reduce(into: []) { all, c in                      // two label lines at the end overlap by a break
            if let last = all.last, NSMaxRange(last) >= c.location { all[all.count - 1] = NSUnionRange(last, c) } else { all.append(c) }
        }
        let out = NSMutableString(string: text)
        for c in cuts.reversed() { out.deleteCharacters(in: c) }
        let moved: [Components.Schemas.TextRef] = refs.compactMap { r in
            guard ours(r), let a = r.start.map(Int.init), let b = r.end.map(Int.init) else { return r }
            if cuts.contains(where: { NSIntersectionRange($0, NSRange(location: a, length: b - a)).length > 0 }) { return nil }
            let before = cuts.filter { $0.location + $0.length <= a }.reduce(0) { $0 + $1.length }
            var m = r
            m.start = Int32(a - before)
            m.end = Int32(b - before)
            return m
        }
        var words = out as String                                     // its end only: the references count from its start
        while let last = words.last, last.isWhitespace { words.removeLast() }
        return (words, moved)
    }

    /// The card's headline and the line under it.
    static func headline(_ rows: [SignInRow], me: String?, now: Date = Date(), time: (Double) -> String = clock) -> (title: String, sub: String) {
        let states = rows.map { $0.state(at: now) }
        let n = rows.count
        let whom = waitsFor(rows, me: me)
        let soonest = zip(rows, states).filter { $1 == "waiting" }.compactMap(\.0.expiresAt).min()
        func expiry(_ links: String) -> String {
            guard let soonest else { return forLine(rows) }
            let left = Int((soonest - now.timeIntervalSince1970) / 60)
            return "\(links) \(time(soonest))" + (left >= 1 ? ", in \(left) min" : "")
        }
        if n == 1, let r = rows.first {
            switch states[0] {
            case "waiting": return ("\(r.name) waits for \(whom)", expiry("Link expires"))
            case "finishing": return ("\(r.name) is finishing", forLine(rows))
            case "done": return ("\(r.name) is signed in", usedBy(r))
            case "failed": return ("\(r.name) didn't sign in", forLine(rows))
            default:
                let ran = r.expiresAt.map { "It ran out at \(time($0))" } ?? "It ran out"
                return ("\(r.name)'s link expired", [ran, forLine(rows)].joined(separator: " · "))
            }
        }
        if states.allSatisfy({ $0 == "waiting" }) { return ("\(n) sign-ins wait for \(whom)", expiry("Links expire")) }
        if states.allSatisfy({ $0 == "done" }), let r = rows.first { return ("All \(n) signed in", usedBy(r, them: true)) }
        if states.allSatisfy({ $0 == "expired" }) { return ("\(n) links expired", forLine(rows)) }
        let done = states.filter { $0 == "done" }.count
        let rest = zip(rows, states).filter { $1 != "done" }.map { r, s in
            switch s {
            case "waiting": return "\(r.name) waits"
            case "finishing": return "\(r.name) is finishing"
            case "failed": return "\(r.name) failed"
            default: return "\(r.name) expired"
            }
        }
        return ("\(done) of \(n) signed in", rest.joined(separator: " · "))
    }

    /// "you" when they're all yours, else the person's handle ("@james"), or "someone"
    static func waitsFor(_ rows: [SignInRow], me: String?) -> String {
        let people = Set(rows.compactMap(\.person))
        if let me, people == [me] { return "you" }
        return people.count == 1 ? "@\(people.first!)" : "someone"
    }

    /// "For @cfo on mac-m4", or "On mac-m4" from a form
    static func forLine(_ rows: [SignInRow]) -> String {
        let machine = rows.first?.machine.map { MachineNames.shared.name($0) }
        let agent = rows.first?.agent
        switch (agent, machine) {
        case let (a?, m?): return "For @\(a) on \(m)"
        case let (a?, nil): return "For @\(a)"
        case let (nil, m?): return "On \(m)"
        default: return "For the agents here"
        }
    }

    /// Done: who can use it now. "cfo can use it on mac-m4", or "Agents can use it…" from a form.
    private static func usedBy(_ r: SignInRow, them: Bool = false) -> String {
        let who = r.agent ?? "Agents"
        let where_ = r.machine.map { " on \(MachineNames.shared.name($0))" } ?? ""
        return "\(who) can use \(them ? "them" : "it")\(where_)"
    }

    /// A time as the apps show one: the reader's own clock
    static func clock(_ seconds: Double) -> String {
        Date(timeIntervalSince1970: seconds).formatted(date: .omitted, time: .shortened)
    }

    /// A row's status as words: what it shows, and VoiceOver's label for the row.
    static func status(_ r: SignInRow, me: String?, now: Date = Date(), time: (Double) -> String = clock) -> String {
        let mine = me != nil && r.person == me
        switch r.state(at: now) {
        case "waiting": return "Not signed in"
        case "finishing": return mine ? "Finishing in your browser…" : "Finishing in \(r.person.map { "@\($0)'s" } ?? "their") browser…"
        case "done":
            let at = r.doneAt.map { " · \(time($0))" } ?? ""
            return (r.account.map { "as \($0)" } ?? "Signed in") + at
        case "failed":
            // core words it for its person ("You cancelled…"): anyone else reads their handle
            guard let error = r.error else { return "It didn't sign in." }
            if !mine, let person = r.person, error.hasPrefix("You ") { return "@\(person) " + error.dropFirst(4) }
            return error
        default: return "Expired"
        }
    }

    /// The reply Ask for a new link posts: the agent, named, asked for one.
    static func askWords(_ r: SignInRow) -> String? {
        r.agent.map { "@\($0) \(r.name)'s sign-in \(r.state == "failed" ? "didn't work" : "link expired"). Please send a new one." }
    }
}

struct SignInCardView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.webAuthenticationSession) private var webSession
    let message: Message
    let rows: [SignInRow]
    @State private var open = false
    @State private var busy: String?
    @State private var asked: Set<String> = []
    @State private var problem: String?
    @ScaledMetric(relativeTo: .body) private var icon: CGFloat = 24

    private var me: String? { model.me?.handle }

    var body: some View {
        // once a minute: "in 15 min", and a link running out while nobody fetched the post
        TimelineView(.periodic(from: .now, by: 30)) { context in
            card(now: context.date)
        }
    }

    private func card(now: Date) -> some View {
        let head = SignInCard.headline(rows, me: me, now: now)
        // the fold, while something's left to do and the line under the headline doesn't say it already
        let folded = rows.contains { $0.agent != nil } && rows.contains { $0.state(at: now) != "done" }
            && !head.sub.contains(SignInCard.forLine(rows))
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Text(head.title).font(.title3.weight(.semibold)).foregroundStyle(.primary)
                Text(head.sub).font(.subheadline).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(12)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            ForEach(rows) { r in
                Divider()
                row(r, now: now, named: head.title.contains("@"))
            }
            if folded {
                Divider()
                DisclosureGroup(isExpanded: $open) {
                    Text(foldWords(now: now))
                        .font(.subheadline).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                } label: {
                    Text(SignInCard.forLine(rows)).font(.subheadline).foregroundStyle(.secondary)
                }
                .padding(.horizontal, 12).padding(.vertical, 6)
                .frame(minHeight: 44)
                .accessibilityIdentifier("sign-in-fold")
            }
            if let problem {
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
        .accessibilityIdentifier("sign-in-card")
    }

    /// The fold's words: who asked, where it's kept, and when the links run out.
    private func foldWords(now: Date) -> String {
        var lines: [String] = []
        if let agent = rows.first?.agent, let machine = rows.first?.machine {
            lines.append("@\(agent) asked for \(rows.count == 1 ? "it" : "them"). Each is kept in the vault on \(MachineNames.shared.name(machine)).")
        }
        let waiting = rows.filter { $0.state(at: now) == "waiting" }.compactMap(\.expiresAt).min()
        if let waiting { lines.append("Links expire \(SignInCard.clock(waiting)).") }
        lines.append(rows.contains { $0.person == me } ? "Each opens in your browser."
                     : "Only \(SignInCard.waitsFor(rows, me: me)) can sign in here.")
        return lines.joined(separator: " ")
    }

    @ViewBuilder
    /// `named`: the headline says whom it waits for already
    private func row(_ r: SignInRow, now: Date, named: Bool) -> some View {
        let state = r.state(at: now)
        let mine = me != nil && r.person == me
        let status = SignInCard.status(r, me: me, now: now)
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 10) { name(r); statusView(r, state, status) ; Spacer(minLength: 0) }
                VStack(alignment: .leading, spacing: 4) { name(r); statusView(r, state, status) }
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel(label(r, status: status, mine: mine))
            if mine { buttons(r, state) }
            if !mine && !named && (state == "waiting" || state == "finishing" || state == "expired"), r.person != nil {
                Text("Waits for \(SignInCard.waitsFor([r], me: me))")
                    .font(.footnote).foregroundStyle(.secondary)
                    .accessibilityHidden(true)            // said in the row's label
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .accessibilityIdentifier("sign-in-row-\(r.id)")
    }

    private func name(_ r: SignInRow) -> some View {
        HStack(alignment: .center, spacing: 8) {
            ExtensionIcon(url: nil, monogram: Marketplace.monogram(r.name, id: r.service), size: icon)
            Text(r.name).font(.body.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func statusView(_ r: SignInRow, _ state: String, _ status: String) -> some View {
        StateMark(mark: StateMark.mark(signIn: state), text: status)
    }

    private func label(_ r: SignInRow, status: String, mine: Bool) -> String {
        var words = "\(r.name): \(status)"
        if !mine, let person = r.person, ["waiting", "finishing", "expired"].contains(r.state) { words += ". Waits for @\(person)" }
        return words
    }

    /// The person's buttons, a row's state's own: Sign in, Open the page again, Ask for a new link (a failed go link can't
    /// be used again, so a failed one asks for a new link as an expired one does).
    @ViewBuilder
    private func buttons(_ r: SignInRow, _ state: String) -> some View {
        switch state {
        case "waiting" where r.link != nil:
            Button { Task { await signIn(r) } } label: { wide(r, "Sign in") }
                .buttonStyle(.borderedProminent).tint(Tone.new)
                .accessibilityLabel("Sign in to \(r.name)")
                .accessibilityIdentifier("sign-in-go")
        case "finishing" where r.link != nil:
            Button { Task { await signIn(r) } } label: {
                Text("Open the page again").font(.subheadline).underline()
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityLabel("Open \(r.name)'s page again")
            .accessibilityIdentifier("sign-in-reopen")
        case "expired" where r.agent != nil, "failed" where r.agent != nil:
            Button { Task { await ask(r) } } label: { wide(r, asked.contains(r.id) ? "Asked for a new link" : "Ask for a new link") }
                .buttonStyle(.bordered).tint(.primary)
                .disabled(asked.contains(r.id))
                .accessibilityLabel("Ask @\(r.agent ?? "") for a new \(r.name) link")
                .accessibilityIdentifier("sign-in-ask")
        default:
            EmptyView()
        }
    }

    private func wide(_ r: SignInRow, _ title: String) -> some View {
        HStack(spacing: 6) {
            if busy == r.id { MarkLoader().controlSize(.small) }
            Text(title).font(.body.weight(.semibold))
        }
        .frame(maxWidth: .infinity, minHeight: 44)
        .contentShape(Rectangle())
    }

    /// The go link, in the system's sign-in window (MB-820): core checks it's yours and waiting first, and finishes it as
    /// you when the provider sends it back. The post follows on its own once core has it.
    private func signIn(_ r: SignInRow) async {
        guard busy == nil, let link = r.link, let url = URL(string: link) else { return }
        guard SignInWindow.isSignIn(url, board: model.api?.baseURL) else {
            problem = SignInWindow.cantOpen
            return
        }
        busy = r.id
        problem = nil
        defer { busy = nil }
        await SignInWindow.open(url, session: webSession, model: model)
    }

    /// A reply in the post's thread that names the agent, asking it for a new link.
    private func ask(_ r: SignInRow) async {
        guard busy == nil, let words = SignInCard.askWords(r), let api = model.api else { return }
        busy = r.id
        problem = nil
        defer { busy = nil }
        do {
            _ = try await api.post(in: message.channelId, body: words, answer: Replies.reply(to: message))
            asked.insert(r.id)
        } catch {
            problem = LoadFailure.line("Couldn't ask for a new link", error)
        }
    }
}

/// A row's state as its mark and its words, as the sign-in card's rows show them (MB-1056): shared with commands' cards
/// (MB-1190), so a state looks the same wherever it's shown. Red is failed's alone; what ended quietly is grey.
struct StateMark: View {
    enum Mark: Equatable {
        /// not started: the words alone
        case waiting
        /// the app's spinner
        case running
        case done
        case failed
        /// a sign-in's link that ran out (MB-1056)
        case expired
        /// grey, with its symbol: a command cancelled or expired (MB-1190)
        case quiet(String)
    }

    let mark: Mark
    let text: String

    var body: some View {
        Group {
            switch mark {
            case .done: Label { Text(text) } icon: { Image(systemName: "checkmark") }.foregroundStyle(Tone.done)
            case .failed: Label { Text(text) } icon: { Image(systemName: "xmark") }.foregroundStyle(Tone.needsYou)
            case .expired: Label { Text(text) } icon: { Image(systemName: "clock") }.foregroundStyle(Tone.warm)
            case .running: Label { Text(text) } icon: { MarkLoader().controlSize(.small) }.foregroundStyle(.primary)
            case .quiet(let symbol): Label { Text(text) } icon: { Image(systemName: symbol) }.foregroundStyle(.secondary)
            case .waiting: Text(text).foregroundStyle(.secondary)
            }
        }
        .font(.subheadline)
        .labelStyle(.titleAndIcon)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// A sign-in row's state as its mark.
    static func mark(signIn state: String) -> Mark {
        switch state {
        case "done": return .done
        case "failed": return .failed
        case "expired": return .expired
        case "finishing": return .running
        default: return .waiting
        }
    }
}
