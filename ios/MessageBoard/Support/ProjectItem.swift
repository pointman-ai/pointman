import SwiftUI

// One item of a project (design: thread 2141): where it stands and how it got there. Its state (a
// menu that moves it), its people, its fields, what it needs, its links and PRs, and every move,
// by hand or on evidence, with Undo on the latest. Shared with the Mac.

struct ProjectItemView: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
    /// the Mac opens a thread through its window's navigator (ProjectItemView+Mac)
    @Environment(\.openThread) private var openThreadOnMac
    #endif
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look
    @Environment(\.openURL) private var openURL
    let id: String
    @State private var moves: [BoardV1.Move] = []
    @State private var failed: String?

    private var item: BoardV1.Item? { model.projects.items[id] }

    var body: some View {
        Group {
            if let item {
                ScrollView {
                    VStack(alignment: .leading, spacing: Space.l) {
                        header(item)
                        fields(item)
                        if let body = item.body, !body.isEmpty {
                            Text(LocalizedStringKey(body)).font(.body).textSelection(.enabled)
                                .padding(Space.m).frame(maxWidth: .infinity, alignment: .leading).card(scheme, look)
                        }
                        talk(item)
                        if let needs = item.needs, !needs.isEmpty { section("Needs") { list(needs) } }
                        if let links = item.links, !links.isEmpty { section("Links") { linkList(links) } }
                        section("Moves") { moveList }
                    }
                    .padding(Space.l)
                    .frame(maxWidth: 720, alignment: .leading)
                    .frame(maxWidth: .infinity)
                }
            } else if let failed {
                LoadFailedView(failure: LoadFailure(message: failed, offline: false)) { await load() }
            } else {
                LoadingView()
            }
        }
        .background { SkyBackground() }
        .navigationTitle(item?.ref ?? "")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .task(id: id) { await load() }
        .refreshable { await load() }
    }

    // MARK: parts

    private func header(_ item: BoardV1.Item) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            KindMark(kind: item.kind)              // its ref is the title above (rule 8: once per screen)
            Text(item.title).font(.title2.weight(.bold)).textSelection(.enabled)
            HStack(spacing: Space.s) {
                Menu {
                    ForEach(ProjectColumn.allCases.filter { $0.rawValue != item.category }) { column in
                        Button(column.title) { move(to: column.rawValue) }
                    }
                } label: {
                    HStack(spacing: 6) {
                        if let column = ProjectColumn(rawValue: item.category) { ColumnDot(column: column) }
                        Text(item.state)
                        Image(systemName: "chevron.down").imageScale(.small)
                    }
                    .font(.subheadline.weight(.semibold))
                    .padding(.horizontal, Space.m).frame(minHeight: 36)
                    .foregroundStyle(Tone.new)
                    .background(Tone.new.opacity(Fill.chip), in: Capsule())
                }
                .menuStyle(.button).buttonStyle(.plain)
                .accessibilityLabel("State: \(item.state). Move it")
                if let status = CardStatus.of(item, me: model.me?.handle) { StatusChip(status: status) }
            }
            if let failed { Text(failed).font(.footnote).foregroundStyle(Tone.needsYou) }
        }
    }

    /// Its own thread: the talk about it, with its owner and whoever's at work on it.
    private func talk(_ item: BoardV1.Item) -> some View {
        Button { openThread() } label: {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.thread == nil ? "Talk about it" : "Its thread").font(.subheadline.weight(.semibold))
                    Text(item.thread == nil ? "Starts a thread for \(item.ref ?? "it") in its project's channel" : "The talk, and the agents at work on it")
                        .font(.caption).foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: "bubble.left.and.bubble.right").foregroundStyle(Tone.new)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(Space.m)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .hoverTarget()
        .card(scheme, look)
    }

    private func fields(_ item: BoardV1.Item) -> some View {
        VStack(spacing: 0) {
            if let owner = item.owner { row("Owner") { person(owner) } }
            if let doers = item.doers, !doers.isEmpty { row("Doing it") { HStack { ForEach(doers, id: \.self) { person($0) } } } }
            if let reviewers = item.reviewers, !reviewers.isEmpty { row("Reviewers") { HStack { ForEach(reviewers, id: \.self) { person($0) } } } }
            if let parent = item.parent, let up = model.projects.items[parent] { row("Under") { Text(up.title).lineLimit(1) } }
            if let sprint = item.sprint { row("Sprint") { Text(sprint) } }
            if let milestone = item.milestone { row("Milestone") { Text(milestone) } }
            if let priority = item.priority { row("Priority") { Text(priority.capitalized) } }
            if let target = item.target ?? item.deadline { row(item.deadline == nil ? "Target" : "Deadline") { Text(target) } }
            if let done = item.doneWhen, !done.isEmpty { row("Done when") { Text(done.map(Self.words).joined(separator: ", then ")).lineLimit(2) } }
        }
        .card(scheme, look)
    }

    private func row(_ name: String, @ViewBuilder _ value: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.m) {
            Text(name).font(.subheadline).foregroundStyle(.secondary).frame(width: 96, alignment: .leading)
            value().font(.subheadline)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Space.m).frame(minHeight: 40)
        .overlay(alignment: .bottom) { Divider().padding(.leading, Space.m) }
    }

    private func person(_ handle: String) -> some View {
        HStack(spacing: 6) {
            Avatar(member: model.members.first { $0.handle == handle }, size: 22)
            Text(handle)
        }
    }

    private func section(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(title).font(.footnote.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase)
                .padding(.horizontal, Space.xs)
                .accessibilityAddTraits(.isHeader)
            content()
        }
    }

    private func list(_ refs: [String]) -> some View {
        VStack(spacing: 0) {
            ForEach(refs, id: \.self) { ref in
                let other = model.projects.items.values.first { $0.ref == ref || $0.id == ref }
                HStack(spacing: Space.s) {
                    if let other, let column = ProjectColumn(rawValue: other.category) { ColumnDot(column: column) }
                    Text(ref).font(.subheadline.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                    Text(other?.title ?? "").font(.subheadline).lineLimit(1)
                    Spacer(minLength: 0)
                    if let other { Text(other.state).font(.caption).foregroundStyle(.secondary) }
                }
                .padding(.horizontal, Space.m).frame(minHeight: 40)
            }
        }
        .card(scheme, look)
    }

    private func linkList(_ links: [String]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(links, id: \.self) { link in
                Button { if let url = URL(string: link) { openURL(url) } } label: {
                    HStack(spacing: Space.s) {
                        Image(systemName: link.contains("/pull/") ? "arrow.triangle.pull" : "link").foregroundStyle(.secondary)
                        Text(Self.short(link)).font(.subheadline).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, Space.m).frame(minHeight: 40)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .hoverTarget()
            }
        }
        .card(scheme, look)
    }

    private var moveList: some View {
        VStack(alignment: .leading, spacing: 0) {
            if moves.isEmpty {
                Text("No moves yet").font(.subheadline).foregroundStyle(.secondary).padding(Space.m)
            }
            ForEach(Array(moves.enumerated()), id: \.element.id) { i, m in
                HStack(alignment: .top, spacing: Space.m) {
                    Image(systemName: Self.icon(m)).font(.footnote).foregroundStyle(.secondary)
                        .frame(width: 26, height: 26).background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: Radius.control))
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(m.fromState ?? "New") → \(m.toState)").font(.subheadline.weight(.semibold))
                            .strikethrough(m.undoneAt != nil)
                        Text(Self.why(m)).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    if i == 0, m.undoneAt == nil, m.undoOf == nil {
                        Button("Undo") { undo(m) }.font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                            .frame(minHeight: 44).hoverTarget()
                    }
                }
                .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            }
        }
        .card(scheme, look)
    }

    // MARK: words

    /// "PR merged", "deploy succeeded"
    static func words(_ rule: String) -> String {
        switch rule {
        case "pr.merged": "PR merged"
        case "deploy.succeeded": "deploy succeeded"
        case "children.closed": "everything under it closed"
        case "version.approved": "a version approved"
        default: rule.replacingOccurrences(of: ".", with: " ")
        }
    }

    /// "github.com/jamescalam/message-board/pull/4" → "message-board #4"
    static func short(_ link: String) -> String {
        if let m = link.wholeMatch(of: /https:\/\/github\.com\/[^\/]+\/([^\/]+)\/(pull|issues)\/(\d+).*/) { return "\(m.1) #\(m.3)" }
        return link.replacingOccurrences(of: "https://", with: "")
    }

    static func icon(_ m: BoardV1.Move) -> String {
        if m.undoOf != nil { return "arrow.uturn.backward" }
        if m.by == nil { return "bolt.fill" }               // on evidence
        return "hand.point.up.left"
    }

    /// Who or what moved it, why, and when.
    static func why(_ m: BoardV1.Move) -> String {
        var parts: [String] = []
        if let by = m.by { parts.append("by \(by)") } else { parts.append("on evidence") }
        if let reason = m.reason, !reason.isEmpty { parts.append(reason) }
        let at = (try? Date(m.at, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)))
            ?? (try? Date(m.at, strategy: .iso8601))
        if let at {
            parts.append(at.formatted(.relative(presentation: .named)))
        }
        return parts.joined(separator: " · ")
    }

    // MARK: doing

    private func session() async -> (API, String)? {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return nil }
        return (api, ws)
    }

    private func load() async {
        guard let (api, ws) = await session() else { return }
        do {
            let v1 = BoardV1(api)
            async let got = v1.item(id, in: ws)
            async let log = v1.moves(of: id, in: ws)
            model.projects.took(try await got)
            moves = try await log
            failed = nil
        } catch {
            if item == nil { failed = error.localizedDescription }
        }
    }

    private func move(to target: String) {
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                try await model.projects.move(id, to: target, api: api, ws: ws)
                failed = nil
                await load()
            } catch { failed = error.localizedDescription }
        }
    }

    /// Opens the item's thread, made the first time.
    private func openThread() {
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                let thr = try await BoardV1(api).thread(of: id, in: ws)
                guard let n = Int(thr.replacingOccurrences(of: "thr_", with: "")) else { return }
                #if os(macOS)
                openThreadOnMac(n)
                #else
                model.open(.thread(n))
                #endif
                await load()
            } catch { failed = error.localizedDescription }
        }
    }

    private func undo(_ m: BoardV1.Move) {
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                try await model.projects.undo(ShownMove(id: m.id, item: id, ref: item?.ref, from: m.fromState ?? "", to: m.toState), api: api, ws: ws)
                failed = nil
                await load()
            } catch { failed = error.localizedDescription }
        }
    }
}

/// How a card's view opens a thread on the Mac (its window's Navigator); set in MainWindow.
struct OpenThreadKey: EnvironmentKey {
    static let defaultValue: (Int) -> Void = { _ in }
}

extension EnvironmentValues {
    var openThread: (Int) -> Void {
        get { self[OpenThreadKey.self] }
        set { self[OpenThreadKey.self] = newValue }
    }
}

private extension View {
    /// a card on the theme's sky
    func card(_ scheme: ColorScheme, _ look: Look) -> some View {
        background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(Sky.of(scheme, look: look).edge))
    }
}
