import SwiftUI

// Workflows on the iPad and the iPhone (FLOW-4; MB-596's mock, docs/dev/workflows.md). The list and the editor's parts
// are the apps' own (Workflows/, shared with the Mac); this is how the touch apps show them. On the iPad, Workflows is a
// sidebar row that opens its tile (FLOW-6), and a workflow opens in one sheet with Make · Test · Log. On the iPhone (and
// an iPad window too narrow for columns) it's a tab, in More past five, and a card in the panes' stack, and it's read
// and approve only (FLOW-7, James's call; FLOW-12): a workflow opens on its graph, with its Log, and an agent's draft
// first, to accept or reject. Nothing's made, edited or deleted there.

/// The Workflows list and what it opens: in the iPad's tile, the iPhone's tab or card, or its sheet over the tabs.
struct WorkflowsPage: View {
    @Environment(AppModel.self) private var model
    /// in a tile or a card (TileContent): the iPad's tile has no bar, so its list has the + itself
    var inTile = false
    @State private var list = WorkflowList()
    /// the workflow open now: in the sheet on the iPad, as pages on the iPhone
    @State private var open: OpenWorkflow?

    var body: some View {
        WorkflowsList(list: list, open: { name, page in show(WorkflowEditor(name: name), page) }, make: make,
                      makesHere: inTile && model.columns, readsOnly: !model.columns)
            .navigationTitle("Workflows")
            .toolbar {
                if model.columns {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button(action: make) { Image(systemName: "plus") }
                            .accessibilityLabel("Make a workflow")
                            .accessibilityIdentifier("workflows-make")
                    }
                }
            }
            .sheet(item: inSheet) { o in WorkflowSheetShown(editor: o.editor, close: { open = nil }) }
            .navigationDestination(item: inPages) { o in
                WorkflowPages(editor: o.editor, start: WorkflowPage.first(o.page), close: { open = nil })
            }
            // what a save, an accept or a delete changed: the rows again once it's closed
            .onChange(of: open?.id) { was, now in
                if was != nil, now == nil { Task { await list.load(model.api) } }
            }
            // a link to a workflow, on the iPad (MB-657): its sheet, on its Log at a run
            .onChange(of: WorkflowStates.shared.asked, initial: true) { _, ask in
                guard ask != nil, model.columns else { return }
                Task {
                    guard let editor = await WorkflowStates.shared.take(model.api, missing: { model.notice = $0 }) else { return }
                    show(editor, editor.page)
                }
            }
    }

    private func make() { show(WorkflowEditor(name: "", isNew: true), .make) }

    private func show(_ editor: WorkflowEditor, _ page: WorkflowEditor.Page) {
        editor.page = page
        open = OpenWorkflow(editor: editor, page: page)
    }

    /// the iPad's columns: the sheet
    private var inSheet: Binding<OpenWorkflow?> {
        Binding(get: { model.columns ? open : nil }, set: { open = $0 })
    }

    /// the iPhone's tabs: pushed, as pages
    private var inPages: Binding<OpenWorkflow?> {
        Binding(get: { model.columns ? nil : open }, set: { open = $0 })
    }
}

/// The iPad's sheet with Make · Test · Log, page-sized (the sheet reads its workflow as it opens).
struct WorkflowSheetShown: View {
    let editor: WorkflowEditor
    let close: () -> Void

    var body: some View {
        WorkflowSheet(editor: editor, close: close)
            .presentationSizing(.page)
    }
}

/// A workflow opened from the list, and the page it opened on.
struct OpenWorkflow: Identifiable, Hashable {
    let id = UUID()
    let editor: WorkflowEditor
    let page: WorkflowEditor.Page

    static func == (a: Self, b: Self) -> Bool { a.id == b.id }
    func hash(into h: inout Hasher) { h.combine(id) }
}

/// The iPhone's pages of a workflow (read and approve only): an agent's draft waiting, its graph, its Log.
enum WorkflowPage: Hashable, CaseIterable {
    case draft, graph, log

    var title: String {
        switch self {
        case .draft: "Draft"
        case .graph: "Graph"
        case .log: "Log"
        }
    }

    /// its line under the title
    var help: String? {
        switch self {
        case .draft: "An agent's changes. The revision that runs stays as it is until you accept them."
        case .graph: "What it does, read only: make and edit workflows on the Mac or the iPad."
        case .log: nil
        }
    }

    /// The page the list opened it on: its Log, else its graph.
    static func first(_ page: WorkflowEditor.Page) -> WorkflowPage { page == .log ? .log : .graph }

    /// The pages it has: a draft's first while one waits.
    static func shown(draft: Bool) -> [WorkflowPage] { draft ? [.draft, .graph, .log] : [.graph, .log] }
}

/// A workflow on the iPhone: its pages under a switch (Draft, Graph, Log), the page's help, and the page. The graph's
/// node details open under it as one's tapped; a run in the Log shows on the graph. A draft has Accept, which shows every
/// step first and then runs it as you, and Reject.
struct WorkflowPages: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    @State private var page: WorkflowPage
    let close: () -> Void

    init(editor: WorkflowEditor, start: WorkflowPage, close: @escaping () -> Void) {
        self.editor = editor
        _page = State(initialValue: start)
        self.close = close
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                let pages = WorkflowPage.shown(draft: editor.draftWaiting)
                if pages.count > 1 {
                    Picker("Page", selection: $page) {
                        ForEach(pages, id: \.self) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("workflow-pages")
                }
                if let help = page.help { Text(help).font(.subheadline).foregroundStyle(.secondary) }
                content
                if let message = editor.message {
                    Text(message).font(.footnote)
                        .foregroundStyle(editor.problems.isEmpty ? Color.secondary : Tone.needsYou)
                        .accessibilityIdentifier("workflow-message")
                }
            }
            .padding(.horizontal, Space.l)
            .padding(.bottom, Space.xl)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background { SkyBackground() }
        .navigationTitle(editor.title.isEmpty ? "Workflow" : editor.title)
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: summaryShown) {
            WorkflowSwitchOnSummary(editor: editor, saved: close).padding(Space.l)
                .presentationDetents([.medium, .large])
        }
        .task {
            await editor.load(model.api)
            // an agent's draft waiting: it first, where the graph would open
            if editor.draftWaiting, page == .graph { page = .draft }
            if page == .log { await editor.refreshLog(model.api) }
        }
        .onChange(of: page) { _, now in
            editor.page = now == .log ? .log : .make
            if now == .log { Task { await editor.refreshLog(model.api) } }
        }
        .refreshable { await editor.refreshLog(model.api) }
    }

    @ViewBuilder private var content: some View {
        switch page {
        case .draft:
            WorkflowDraftDiff(editor: editor, saved: close, reject: {
                Task { if await editor.reject(model.api) { close() } }
            }, canvas: true)
        case .graph:
            WorkflowPhoneGraph(editor: editor)
        case .log:
            WorkflowLogPage(editor: editor)
        }
    }

    /// The summary before Accept leaves it on, until its own Cancel or switch-on closes it.
    private var summaryShown: Binding<Bool> {
        Binding(get: { editor.summary != nil }, set: { if !$0 { editor.cancelSummary() } })
    }
}

/// The iPhone's graph: the canvas, its details under it, or with a core that sends no graph yet, the file as it's saved.
struct WorkflowPhoneGraph: View {
    @Bindable var editor: WorkflowEditor
    @State private var state = WorkflowGraphState()

    var body: some View {
        if let graph = editor.graph {
            WorkflowGraphPanel(graph: graph, kinds: editor.kinds, saved: editor.layout, problems: editor.graphProblems, state: state,
                               beside: false, maxHeight: 360)
                .accessibilityIdentifier("workflow-graph")
        } else if editor.loading {
            MarkLoader().controlSize(.small).frame(maxWidth: .infinity)
        } else {
            Text(verbatim: editor.loadedText.isEmpty ? " " : editor.loadedText)
                .font(.callout.monospaced())
                .textSelection(.enabled)
                .padding(Space.m)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
                .accessibilityIdentifier("workflow-file")
        }
    }
}

/// A workflow a link opened on the iPhone (Route.workflow, MB-657), over what you were reading as a task's card is: its
/// pages, on its Log at the run asked for, else its graph.
struct WorkflowLinkPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let workflow: String
    var run: Int? = nil
    @State private var editor: WorkflowEditor?
    @State private var missing = false

    var body: some View {
        Group {
            if let editor {
                WorkflowPages(editor: editor, start: run == nil ? .graph : .log, close: { dismiss() })
            } else if missing {
                ContentUnavailableView("That workflow isn't here", systemImage: "arrow.triangle.branch",
                                       description: Text("It was deleted, or it isn't yours to see."))
            } else {
                MarkLoader().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: workflow) {
            guard editor == nil else { return }
            guard let name = await WorkflowStates.shared.name(of: workflow, api: model.api) else { missing = true; return }
            let made = WorkflowEditor(name: name)
            made.page = run == nil ? .make : .log
            made.runShown = run
            editor = made
        }
    }
}
