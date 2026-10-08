import SwiftUI

// What a panel shows on the iPad and iPhone (MB-290, MB-342), each kind its native view: a thread is
// the thread view, a terminal the terminal (or its opener), an extension's pane PaneView through the
// hub, and Inbox, a file or artifact, a page, a GitHub link and the Claude accounts their own. Shared
// by the iPad's tiles and the iPhone's stack.

struct TileContent: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    var focused = true

    var body: some View {
        content
            .navigationTitle(TileTitles.title(panel.content, model: model))
            .navigationBarTitleDisplayMode(.inline)
    }

    /// the post a link to this thread pointed at (the iPad's columns)
    private func focusPost(_ thread: Int) -> Int? {
        if case .thread(let id, let post)? = model.detailRoot, id == thread { return post }
        return nil
    }

    @ViewBuilder private var content: some View {
        switch panel.content?.kind {
        case nil:
            TileChooser(panel: panel)
        case .thread?:
            if let thread = panel.content?.thread {
                ThreadView(threadId: thread, focus: focusPost(thread)).id(thread)
            } else {
                ContentUnavailableView("Pick a thread", systemImage: "bubble.left",
                                       description: Text("A thread picked in the list opens here."))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background { SkyBackground() }
            }
        case .inbox?:
            InboxView()
        case .file?, .artifact?:
            if let asset = panel.content?.asset {
                AssetDetailView(assetId: asset, initialVersion: panel.content?.version)
            }
        case .accounts?:
            PaneOrNative(slot: panel.id, request: .accounts(source: panel.content?.source),     // rota's pane (P5)
                         isGone: { [tiles, id = panel.id] in tiles.tree.panel(id) == nil }) {
                TileAccounts(source: panel.content?.source)
            }
        case .terminal?:
            TerminalTile(panel: panel)
        case .page?:
            if let url = panel.content?.url.flatMap(URL.init(string:)) {
                SafariView(url: url).id(url).ignoresSafeArea(edges: .bottom)
            }
        case .github?:
            if let url = panel.content?.url.flatMap(URL.init(string:)) {
                PaneOrNative(slot: panel.id, request: .gitHub(url),                                   // github's pane (P5)
                             isGone: { [tiles, id = panel.id] in tiles.tree.panel(id) == nil }) { TileGitHub(url: url).id(url) }
            }
        case .pane?:
            PaneTile(panel: panel)
        }
    }
}

enum TileTitles {
    @MainActor
    static func title(_ content: PanelContent?, model: AppModel) -> String {
        guard let content else { return "New panel" }
        switch content.kind {
        case .thread: return content.thread.map { model.knownThread($0)?.title ?? "Thread \($0)" } ?? "Thread"
        case .file, .artifact: return content.title ?? content.asset.map { "\(content.kind.title) \($0)" } ?? content.kind.title
        case .page: return content.url.flatMap { URL(string: $0)?.host() } ?? content.kind.title
        case .terminal:
            guard case .object(let t)? = content.pane?.raw["terminal"] else { return content.kind.title }
            if let h = t["handle"]?.string { return "@\(h)'s session" }
            return t["machine"]?.string.map { "Shell on \($0)" } ?? content.kind.title
        case .github: return content.url.flatMap(URL.init(string:)).map(GitHubViewer.label) ?? content.kind.title
        case .pane:
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            return open?.title ?? content.pane?.raw["extension"]?.string?.capitalized ?? content.kind.title
        default: return content.kind.title
        }
    }
}

extension TileTitles {
    /// under a panel's title: a thread's channel, the machine a pane is on, or the agent that opened it
    @MainActor
    static func subtitle(_ content: PanelContent?, model: AppModel) -> String? {
        guard let content else { return nil }
        switch content.kind {
        case .thread:
            guard let t = content.thread, let channel = model.knownThread(t)?.channel else { return nil }
            return model.channels.first { $0.id == channel }.map { $0.isDM ? $0.title : "#\($0.name ?? $0.title)" }
        case .pane, .terminal:
            if let by = content.pane?.raw["opened_by"]?.string, by != model.me?.handle { return "opened by @\(by)" }
            return model.paneHub?.panes.values.first { $0.request == content.pane?.request() }?.machine
        default: return nil
        }
    }
}

/// A new panel: what goes in it. Files and artifacts come from their posts, so they aren't here.
struct TileChooser: View {
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel

    static let kinds: [PanelKind] = [.thread, .inbox, .terminal, .accounts]

    var body: some View {
        VStack(spacing: Space.m) {
            Text("What goes here?").font(.headline)
            VStack(spacing: Space.xs) {
                ForEach(Self.kinds) { kind in
                    Button {
                        withAnimation(.snappy(duration: 0.2)) { tiles.set(panel.id, content: PanelContent(kind: kind)) }
                    } label: {
                        Label(kind.title, systemImage: kind.symbol)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, Space.m).frame(minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous).fill(Color.primary.opacity(0.05)))
                    .accessibilityIdentifier("tile-choose-\(kind.rawValue)")
                }
                // extensions' panes that open by hand (opens "menu"), where a node runs them
                ForEach(ExtensionPanes.menu) { pick in
                    Button {
                        withAnimation(.snappy(duration: 0.2)) {
                            tiles.set(panel.id, content: PanelContent(kind: .pane, pane: pick.spec))
                        }
                    } label: {
                        Label(pick.title, systemImage: PanelKind.pane.symbol)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, Space.m).frame(minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous).fill(Color.primary.opacity(0.05)))
                    .accessibilityIdentifier("tile-choose-\(pick.id)")
                }
            }
            .frame(maxWidth: 300)
            Text("Or pick a thread in the list: it opens in the panel with the focus.")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(maxWidth: 300)
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { SkyBackground() }
    }
}

/// An extension's pane: opened through core into this panel's slot (its id), so a layout read back
/// keeps it open. Closing the panel closes the pane.
struct PaneTile: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    @State private var problem: String?

    private var session: PaneSession? { model.paneHub?.session(panel.id) }

    var body: some View {
        Group {
            if let session {
                PaneView(pane: session, connected: model.paneHub?.connected ?? false)
                    .safeAreaInset(edge: .top, spacing: 0) {
                        if let by = session.openedBy, by != model.me?.handle {
                            Text("opened by @\(by)").font(.caption).foregroundStyle(.secondary)
                                .frame(maxWidth: .infinity).padding(.vertical, 4).background(.bar)
                        }
                    }
                    .transition(.opacity)
            } else if let problem {
                ContentUnavailableView("Couldn't open this pane", systemImage: "exclamationmark.triangle", description: Text(problem))
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .animation(.smooth(duration: 0.25), value: session == nil)
        .task(id: panel.content?.pane) { await open() }
        .onDisappear {                              // the panel closed: its pane closes with it
            let id = panel.id, hub = model.paneHub
            DispatchQueue.main.async { if tiles.tree.panel(id) == nil { hub?.close(id) } }
        }
    }

    private func open() async {
        guard let hub = model.paneHub, let r = panel.content?.pane?.request() else {
            problem = "This app doesn't know how to open it."
            return
        }
        if let s = hub.session(panel.id), s.request == r { return }
        do {
            try await hub.open(r, in: panel.id)
            problem = nil
        } catch is CancellationError {
            return
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

/// A terminal in a panel: the app's one terminal when it's this panel's, else what opens one. A phone
/// has one terminal at a time, so another opened elsewhere takes over and this one offers to open again.
struct TerminalTile: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    @State private var screen = TerminalScreenBox()

    private var session: TerminalSession? {
        guard let id = panel.content?.session, let t = model.terminal, t.id.uuidString == id else { return nil }
        return t
    }

    var body: some View {
        if let session {
            VStack(spacing: 0) {
                TerminalLiveBanner(session: session)
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                TerminalCanvas(session: session, box: screen)
                    .clipShape(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
                    .padding(.horizontal, Space.s)
                if session.isLive && session.target.kind == .session && TerminalTyping.allowed {
                    HStack {
                        Spacer()
                        Button(session.keysOn ? "Give back the keys" : "Take the keys") {
                            session.takeKeys(!session.keysOn)
                            if session.keysOn { screen.view?.becomeFirstResponder() } else { screen.view?.resignFirstResponder() }
                        }
                        .buttonStyle(.bordered)
                    }
                    .padding(Space.s)
                }
            }
            .background { SkyBackground() }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button(role: .destructive) { session.close() } label: { Image(systemName: "xmark.circle") }
                        .accessibilityLabel("End the terminal")
                }
            }
        } else {
            opener
        }
    }

    /// This panel shows `s` now; what it opens is kept, so a closed one opens again with one tap.
    private func take(_ s: TerminalSession) {
        model.terminalShown = false                         // here, not in the sheet
        tiles.set(panel.id, content: PanelContent(kind: .terminal, session: s.id.uuidString,
                                                  pane: PanelLayoutBridge.terminalSpec(s.target)))
    }

    /// what the layout says this panel opened, when it isn't open now
    private var saved: TerminalTarget? {
        guard case .object(let t)? = panel.content?.pane?.raw["terminal"], let machine = t["machine"]?.string else { return nil }
        let thread = t["thread"]?.string.flatMap { Int($0.replacingOccurrences(of: "thr_", with: "")) }
        if t["kind"]?.string == "session", let handle = t["handle"]?.string { return .session(handle, on: machine, thread: thread) }
        return .shell(on: machine, in: t["folder"]?.string)
    }

    private var opener: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                if let again = saved, model.canOpenTerminals {
                    Button {
                        Task { await model.openTerminal(again) { take($0) } }
                    } label: {
                        Label("Open \(again.title)", systemImage: "arrow.clockwise")
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .frame(minHeight: 36)
                    }
                    .buttonStyle(.borderedProminent)
                    .accessibilityIdentifier("terminal-reopen")
                }
                if !model.canOpenTerminals {
                    Text("Only the workspace's owners open terminals.").foregroundStyle(.secondary)
                } else if model.machines.isEmpty {
                    ProgressView()
                } else {
                    ForEach(model.machines) { m in
                        VStack(alignment: .leading, spacing: Space.xs) {
                            Text(m.machine).font(.callout.weight(.semibold))
                            OpenTerminalRow(machine: m) { take($0) }
                        }
                    }
                }
                Text("An agent's session, opened from its thread, shows in the terminal sheet.")
                    .font(.caption).foregroundStyle(.tertiary)
            }
            .frame(maxWidth: 520, alignment: .leading)
            .padding(Space.xl)
            .frame(maxWidth: .infinity)
        }
        .background { SkyBackground() }
        .task { await model.refreshStatus() }               // which machines take terminals now
    }
}

/// A GitHub link's diff in a panel: its viewer, kept while the panel shows that link.
private struct TileGitHub: View {
    let url: URL
    @State private var load: GitHubViewLoad?

    var body: some View {
        Group {
            if let load { GitHubViewerView(load: load) { GitHubViewer.openOutside($0) } }
            else { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
        }
        .onAppear { if load == nil { load = GitHubViewLoad(url: url) } }
    }
}

/// The Claude accounts (rota) on the machine its source names, or the first that has them.
private struct TileAccounts: View {
    @Environment(AppModel.self) private var model
    let source: String?

    private var machine: String? {
        if let s = source, let at = s.lastIndex(of: "@") { return String(s[s.index(after: at)...]) }
        return model.machines.first?.machine
    }

    var body: some View {
        List {
            if let machine { RotaAccountsSection(machine: machine) }
            else { ProgressView() }
        }
        .scrollContentBackground(.hidden)
        .background { SkyBackground() }
    }
}
