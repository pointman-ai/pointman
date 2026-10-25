import SwiftUI

// Workflows on the iPad and the iPhone (FLOW-4; MB-596's mock, docs/dev/workflows.md). The list and the editor's parts
// are the apps' own (Workflows/, shared with the Mac); this is how the touch apps show them. On the iPad, Workflows is a
// sidebar row that opens its tile (FLOW-6), and a workflow opens in one sheet with Make · Test · Log. On the iPhone (and
// an iPad window too narrow for columns) it's a tab, in More past five, and a card in the panes' stack, and a workflow
// opens as pages, since one sheet won't fit: Source → Filter → Do this under the three-part bar, then Test; its Log on
// its own.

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
                      makesHere: inTile && model.columns)
            .navigationTitle("Workflows")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button(action: make) { Image(systemName: "plus") }
                        .accessibilityLabel("Make a workflow")
                        .accessibilityIdentifier("workflows-make")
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

/// The iPhone's pages of a workflow, in order, and where ‹ and Next go from each (MB-596's mock 2: "On iPhone the steps
/// become three pages, since one sheet won't fit"). An agent's draft waiting comes first, as its diff.
enum WorkflowPage: Hashable, CaseIterable {
    case draft, source, filter, steps, test, log

    var title: String {
        switch self {
        case .draft: "Draft"
        case .source: "Source"
        case .filter: "Filter"
        case .steps: "Do this"
        case .test: "Test"
        case .log: "Log"
        }
    }

    /// its line under the title, as the mock words it
    var help: String? {
        switch self {
        case .draft: "An agent's changes. The revision that runs stays as it is until you accept them."
        case .source: "When this happens."
        case .filter: "Tap a field to add it."
        case .steps: "{{ }} fills in from the event."
        case .test, .log: nil
        }
    }

    /// which of the three-part bar's parts it is: Make's pages only
    var part: Int? {
        switch self {
        case .source: 1
        case .filter: 2
        case .steps: 3
        case .draft, .test, .log: nil
        }
    }

    /// The page the editor's page opens on: Make's first, Test or the Log.
    static func first(_ page: WorkflowEditor.Page) -> WorkflowPage {
        switch page {
        case .make: .source
        case .test: .test
        case .log: .log
        }
    }

    /// Next's page: Make's in order, then Test. None from Test, which saves, or the Log, which stands alone.
    var next: WorkflowPage? {
        switch self {
        case .draft: .source
        case .source: .filter
        case .filter: .steps
        case .steps: .test
        case .test, .log: nil
        }
    }

    /// ‹'s page: the one before, back as far as the page it opened on; nil there, where ‹ closes it.
    func back(from start: WorkflowPage) -> WorkflowPage? {
        guard self != start, self != .log else { return nil }
        let order: [WorkflowPage] = [.draft, .source, .filter, .steps, .test]
        guard let i = order.firstIndex(of: self), let s = order.firstIndex(of: start), i > s else { return nil }
        return order[i - 1]
    }
}

/// A workflow on the iPhone, a page at a time: the page's title and help under the three-part bar, the shared section
/// below, ‹ and Next above. Do this and Test save, in the save button's words (runs as you); a save that leaves it on
/// shows every step first (WorkflowSwitchOnSummary).
struct WorkflowPages: View {
    @Environment(AppModel.self) private var model
    @Bindable var editor: WorkflowEditor
    @State private var start: WorkflowPage
    @State private var page: WorkflowPage
    let close: () -> Void

    /// `page`: one past `start` to show first (renders), with ‹ back through those before it
    init(editor: WorkflowEditor, start: WorkflowPage, page: WorkflowPage? = nil, close: @escaping () -> Void) {
        self.editor = editor
        _start = State(initialValue: start)
        _page = State(initialValue: page ?? start)
        self.close = close
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                if let part = page.part { WorkflowStepBar(part: part) }
                VStack(alignment: .leading, spacing: Space.xs) {
                    Text(page.title).font(.largeTitle.bold())
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("workflow-page-title")
                    if let help = page.help { Text(help).font(.subheadline).foregroundStyle(.secondary) }
                }
                content
            }
            .padding(.horizontal, Space.l)
            .padding(.bottom, Space.xl)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollDismissesKeyboard(.interactively)
        .environment(\.workflowPaged, true)
        .background { SkyBackground() }
        .safeAreaInset(edge: .bottom) { if saves { saveBar } }
        .navigationBarBackButtonHidden()
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                // the page it goes back to, by name ("‹ Source"), as the mock's: a Label in a bar shows its icon only
                Button(action: back) {
                    HStack(spacing: Space.xs) {
                        Image(systemName: "chevron.left").fontWeight(.semibold)
                        Text(page.back(from: start)?.title ?? "Workflows")
                    }
                }
                .accessibilityIdentifier("workflow-back")
            }
            ToolbarItem(placement: .principal) {
                Text(editor.title.isEmpty ? "New workflow" : editor.title).font(.subheadline.weight(.semibold)).lineLimit(1)
            }
            if let next = page.next {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Next") { go(next) }.accessibilityIdentifier("workflow-next")
                }
            }
        }
        .sheet(isPresented: summaryShown) {
            WorkflowSwitchOnSummary(editor: editor, saved: close).padding(Space.l)
                .presentationDetents([.medium, .large])
        }
        .task {
            await editor.load(model.api)
            // an agent's draft waiting: its diff first, where Make starts
            if editor.draftWaiting, start == .source, page == .source {
                start = .draft
                page = .draft
            }
            await arrived(page)
        }
        .refreshable { if page == .log { await editor.refreshLog(model.api) } }
    }

    @ViewBuilder private var content: some View {
        switch page {
        case .draft: WorkflowDraftDiff(editor: editor, saved: close, edit: { go(.source) })
        case .source:
            WorkflowNames(editor: editor)
            if editor.asText { WorkflowTextEditor(editor: editor) } else { WorkflowTriggerSection(editor: editor) }
        case .filter:
            if editor.asText { WorkflowTextEditor(editor: editor) } else { WorkflowFilterSection(editor: editor) }
        case .steps:
            if editor.asText { WorkflowTextEditor(editor: editor) } else { WorkflowStepsSection(editor: editor) }
            WorkflowProblems(editor: editor)
        case .test:
            WorkflowTestPage(editor: editor)
            WorkflowProblems(editor: editor)
        case .log: WorkflowLogPage(editor: editor)
        }
    }

    /// Do this and Test save; the draft's own Accept saves it.
    private var saves: Bool { page == .steps || page == .test }

    private var saveBar: some View {
        VStack(spacing: Space.xs) {
            if let message = editor.message {
                Text(message).font(.footnote)
                    .foregroundStyle(editor.problems.isEmpty ? Color.secondary : Tone.needsYou)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            Button {
                // saved (not waiting on the summary): back to the list, as the iPad's sheet closes
                Task { if await editor.askToSave(model.api) { close() } }
            } label: {
                Text(editor.saveWords).font(.headline).frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            // as the sheet's: nothing to save unless it's changed, or it saves on (and then runs as you)
            .disabled(editor.busy || !editor.changed && !editor.savesOn)
            .accessibilityIdentifier("workflow-save")
        }
        .padding(.horizontal, Space.l)
        .padding(.vertical, Space.s)
        .background(.bar)
    }

    /// The summary before a save that leaves it on, until its own Cancel or switch-on closes it.
    private var summaryShown: Binding<Bool> {
        Binding(get: { editor.summary != nil }, set: { if !$0 { editor.cancelSummary() } })
    }

    private func go(_ to: WorkflowPage) {
        withAnimation(.snappy(duration: 0.25)) { page = to }
        Task { await arrived(to) }
    }

    /// What a page needs as it shows, as the sheet's pages do: Test a dry run (once), the Log its runs again.
    private func arrived(_ to: WorkflowPage) async {
        editor.page = switch to {
        case .test: .test
        case .log: .log
        default: .make
        }
        if to == .test, editor.dryRun == nil { await editor.test(model.api) }
        if to == .log { await editor.refreshLog(model.api) }
    }

    private func back() {
        if let before = page.back(from: start) { go(before) } else { close() }
    }
}

/// The three-part bar over Make's pages on the iPhone: Source, Filter, Do this, filled as far as the page shown.
struct WorkflowStepBar: View {
    let part: Int

    var body: some View {
        HStack(spacing: Space.xs) {
            ForEach(1...3, id: \.self) { n in
                Capsule().fill(n <= part ? Tone.new : Color.secondary.opacity(Fill.muted)).frame(height: 4)
            }
        }
        .padding(.top, Space.xs)
        .accessibilityElement()
        .accessibilityLabel("Step \(part) of 3")
    }
}
